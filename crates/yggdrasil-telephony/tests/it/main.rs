//! Unico binario dei test d'integrazione del crate: ogni file è un modulo.
//! Un binario per file voleva dire un link dell'intero crate per ciascuno
//! (nel server 94 link da ~4 GB). Lanciare con `packaging/dev/test.sh`
//! (nextest: un processo per test, quindi segnali, variabili d'ambiente e
//! stato globale restano isolati come prima).

mod blf_context;
mod call_apps;
mod call_apps_dialplan;
mod call_services_dialplan;
mod cdr_export;
mod cdr_store;
mod class_of_service;
mod commands_dialplan;
mod common;
mod conference;
mod config_gen;
mod config_gen_recording;
mod config_gen_security;
mod config_gen_tls;
mod config_gen_voicemail;
mod config_gen_web;
mod contacts_csv;
mod contacts_dialplan;
mod contacts_rules;
mod contacts_store;
mod dialplan;
mod directory_files;
mod directory_formats;
mod directory_store;
mod dnd_dialplan;
mod extension;
mod firmware_store;
mod page_group;
mod parking;
mod personal_sources;
mod personal_store;
mod presence_store;
mod provisioning_custom;
mod provisioning_dhcp;
mod provisioning_fanvil;
mod provisioning_files;
mod provisioning_firmware;
mod provisioning_gigaset;
mod provisioning_grandstream;
mod provisioning_poly;
mod provisioning_snom;
mod provisioning_store;
mod provisioning_tls;
mod provisioning_yealink;
mod queue;
mod queue_follow_me;
mod queue_followme_dialplan;
mod recording;
mod route;
mod routing;
mod schedule;
mod secretary_filter;
mod security;
mod settings;
mod sip_tls_store;
mod sound;
mod stasis_dialplan;
mod template_sandbox;
mod trunk;
mod voicemail;

/// File di `tests/` compilati come binari separati (`[[test]]` in Cargo.toml).
const SEPARATE_BINARIES: &[&str] = &[];

/// Con `autotests = false` cargo ignora in silenzio un file `tests/<nome>.rs`
/// che non sia dichiarato in `Cargo.toml`: ogni file di test va aggiunto qui
/// come modulo di questo binario (o, solo per ragioni precise, come `[[test]]`).
#[test]
fn every_test_file_is_compiled() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let main = include_str!("main.rs");
    let mut missing = Vec::new();
    for (dir, allowed) in [
        (tests.clone(), SEPARATE_BINARIES),
        (tests.join("it"), &["main"][..]),
    ] {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs") {
                let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
                let declared = dir != tests && main.contains(&format!("mod {stem};"));
                if !allowed.contains(&stem.as_str()) && !declared {
                    missing.push(path.display().to_string());
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "file di test non compilati: {missing:?}"
    );
}
