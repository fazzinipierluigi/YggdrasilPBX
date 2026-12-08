//! Generazione della sicurezza (Fase 2, pezzo 7, Task 3): ACL SIP globale
//! `[ygg-firewall]` e «Reti ammesse» degli interni. Le righe sono quelle
//! provate nel Task 1 (`docs/progress/tasks/2026-12-01-prova-sicurezza.md`):
//! in un'ACL di Asterisk vince l'ultima regola che combacia.

use crate::common;

use mongodb::bson::{DateTime, doc, oid::ObjectId};
use std::net::IpAddr;
use yggdrasil_db::{MigrationSet, TenantSlug, provision_tenant};
use yggdrasil_telephony::config_gen::{
    AclInput, FIREWALL_ACL, HostCache, MAX_ACL_BANS, endpoint_acl_lines, generate_config,
    render_firewall_acl, resolve_trunk_hosts, sip_ban_ips,
};
use yggdrasil_telephony::extension::{EXTENSIONS_COLLECTION, create_extension};
use yggdrasil_telephony::security::{
    Access, Ban, BanRule, BanScope, Cidr, NetworkEntry, SecuritySettings, Zone, save_settings,
};
use yggdrasil_telephony::trunk::{
    TrunkAuthMode, TrunkOptions, approve_trunk, create_trunk_with_options,
};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "config-gen-security-test",
    steps: &[],
};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn entry(network: &str, zone: Zone) -> NetworkEntry {
    NetworkEntry {
        network: Cidr::parse(network).unwrap(),
        zone,
        note: None,
    }
}

fn input(networks: Vec<NetworkEntry>, sip_bans: &[&str], trunk_ips: &[&str]) -> AclInput {
    AclInput {
        settings: SecuritySettings {
            networks,
            ..SecuritySettings::default()
        },
        sip_bans: sip_bans.iter().map(|text| ip(text)).collect(),
        trunk_ips: trunk_ips.iter().map(|text| ip(text)).collect(),
    }
}

/// Le righe `deny`/`permit` di un testo.
fn rules(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.starts_with("deny = ") || line.starts_with("permit = "))
        .collect()
}

#[test]
fn empty_settings_write_no_deny() {
    let (text, stats) = render_firewall_acl(&input(Vec::new(), &[], &[]));

    assert_eq!(text, "");
    assert_eq!((stats.bans_written, stats.bans_dropped), (0, 0));
}

#[test]
fn blocked_network_and_active_ban_become_deny() {
    let (text, stats) = render_firewall_acl(&input(
        vec![entry("10.9.0.0/16", Zone::Blocked)],
        &["203.0.113.7", "2001:db8::bad"],
        &[],
    ));

    assert!(
        text.starts_with(&format!("[{FIREWALL_ACL}]\ntype = acl\n")),
        "{text}"
    );
    assert_eq!(
        rules(&text),
        [
            "deny = 10.9.0.0/16",
            "deny = 203.0.113.7/32",
            "deny = 2001:db8::bad/128"
        ],
        "{text}"
    );
    assert!(text.ends_with("\n\n"), "{text}");
    assert_eq!((stats.bans_written, stats.bans_dropped), (2, 0));
}

#[test]
fn trusted_only_sip_denies_all_then_permits_trusted_loopback_and_trunks() {
    let mut acl = input(
        vec![entry("192.168.1.0/24", Zone::Trusted)],
        &[],
        &["198.51.100.5"],
    );
    acl.settings.access.sip = Access::TrustedOnly;

    let (text, _) = render_firewall_acl(&acl);

    assert_eq!(
        rules(&text),
        [
            "deny = 0.0.0.0/0",
            "deny = ::/0",
            "permit = 127.0.0.0/8",
            "permit = 192.168.1.0/24",
            "permit = 198.51.100.5/32",
            "permit = ::1/128",
        ],
        "{text}"
    );
}

#[test]
fn entries_are_ordered_by_increasing_prefix() {
    let (text, _) = render_firewall_acl(&input(
        vec![
            entry("10.1.2.0/24", Zone::Blocked),
            entry("10.0.0.0/8", Zone::Blocked),
            entry("fd00::/8", Zone::Blocked),
            entry("10.1.0.0/16", Zone::Blocked),
        ],
        &["203.0.113.9"],
        &[],
    ));

    assert_eq!(
        rules(&text),
        [
            "deny = 10.0.0.0/8",
            "deny = fd00::/8",
            "deny = 10.1.0.0/16",
            "deny = 10.1.2.0/24",
            "deny = 203.0.113.9/32",
        ],
        "{text}"
    );
}

#[test]
fn trusted_exception_inside_blocked_network_is_permitted_after() {
    let (text, _) = render_firewall_acl(&input(
        vec![
            entry("10.0.0.0/8", Zone::Blocked),
            entry("10.1.2.0/24", Zone::Trusted),
            entry("10.5.0.0/16", Zone::Blocked),
            // Fidata ma fuori da ogni blocco: niente `permit`.
            entry("192.168.0.0/16", Zone::Trusted),
        ],
        &[],
        // Host di un trunk dentro il blocco.
        &["10.7.7.7"],
    ));

    assert_eq!(
        rules(&text),
        [
            "deny = 10.0.0.0/8",
            "deny = 10.5.0.0/16",
            "permit = 10.1.2.0/24",
            "permit = 10.7.7.7/32",
        ],
        "{text}"
    );
}

#[test]
fn a_ban_never_touches_a_trusted_ip() {
    let (text, stats) = render_firewall_acl(&input(
        vec![entry("10.1.2.0/24", Zone::Trusted)],
        &["10.1.2.3", "198.51.100.5", "203.0.113.9"],
        &["198.51.100.5"],
    ));

    assert_eq!(rules(&text), ["deny = 203.0.113.9/32"], "{text}");
    assert_eq!((stats.bans_written, stats.bans_dropped), (1, 0));
}

fn ban(ip: &str, scope: BanScope) -> Ban {
    Ban {
        id: ObjectId::new(),
        ip: ip.to_string(),
        rule: BanRule::Manual,
        scope,
        start: DateTime::from_millis(1_000),
        end: DateTime::from_millis(2_000),
        purge_at: DateTime::from_millis(3_000),
        recidive: 0,
        by: None,
    }
}

#[test]
fn web_only_bans_stay_out_of_the_sip_acl() {
    let bans = [
        ban("203.0.113.1", BanScope::Sip),
        ban("203.0.113.2", BanScope::Web),
        ban("203.0.113.3", BanScope::All),
        ban("::ffff:203.0.113.1", BanScope::All),
        ban("non-un-ip", BanScope::All),
    ];

    // Il doppione (stesso IP in forma mappata) e il testo non valido
    // cadono, l'ordine resta quello dell'ingresso.
    assert_eq!(sip_ban_ips(&bans), [ip("203.0.113.1"), ip("203.0.113.3")]);
}

#[test]
fn acl_keeps_the_2000_most_recent_bans() {
    // L'ingresso è dal più recente: le ultime cinque sono le più vecchie.
    let bans: Vec<String> = (0..MAX_ACL_BANS + 5)
        .map(|n| format!("10.{}.{}.1", n / 250, n % 250))
        .collect();
    let refs: Vec<&str> = bans.iter().map(String::as_str).collect();

    let (text, stats) = render_firewall_acl(&input(Vec::new(), &refs, &[]));

    assert_eq!(MAX_ACL_BANS, 2000);
    assert_eq!(rules(&text).len(), 2000);
    assert_eq!((stats.bans_written, stats.bans_dropped), (2000, 5));
    assert!(
        text.contains(&format!("deny = {}/32", bans[1999])),
        "{text}"
    );
    assert!(
        !text.contains(&format!("deny = {}/32", bans[2000])),
        "{text}"
    );
}

#[test]
fn endpoint_lines_are_empty_without_networks() {
    assert_eq!(endpoint_acl_lines(&[]), "");
}

#[test]
fn endpoint_lines_deny_all_then_permit_each_network() {
    let networks = [
        Cidr::parse("192.168.77.0/24").unwrap(),
        Cidr::parse("fd00::/8").unwrap(),
    ];

    assert_eq!(
        endpoint_acl_lines(&networks),
        "deny = 0.0.0.0/0.0.0.0\n\
         deny = ::/0\n\
         permit = 192.168.77.0/24\n\
         permit = fd00::/8\n"
    );
}

#[tokio::test]
async fn ip_literal_trunk_host_needs_no_dns() {
    let resolved =
        resolve_trunk_hosts(&["198.51.100.5".to_string(), "2001:db8::1".to_string()]).await;

    assert_eq!(
        resolved.ips.into_iter().collect::<Vec<_>>(),
        [ip("198.51.100.5"), ip("2001:db8::1")]
    );
    assert!(resolved.unresolved.is_empty());
}

#[tokio::test]
async fn unresolvable_trunk_host_is_left_out() {
    // `.invalid` non si risolve mai (RFC 2606).
    let resolved = resolve_trunk_hosts(&[
        "host-che-non-esiste.invalid".to_string(),
        "203.0.113.9".to_string(),
    ])
    .await;

    assert_eq!(
        resolved.ips.into_iter().collect::<Vec<_>>(),
        [ip("203.0.113.9")]
    );
    assert_eq!(resolved.unresolved, ["host-che-non-esiste.invalid"]);
}

#[test]
fn nested_levels_write_only_the_needed_rules() {
    let mut acl = input(
        vec![
            entry("192.168.0.0/16", Zone::Trusted),
            entry("192.168.5.0/24", Zone::Blocked),
        ],
        // Dentro la fidata, dentro il blocco, fuori da tutto: nessuno
        // aggiunge una riga.
        &["192.168.7.7", "192.168.5.9", "203.0.113.1"],
        &[],
    );
    acl.settings.access.sip = Access::TrustedOnly;

    let (text, stats) = render_firewall_acl(&acl);

    assert_eq!(
        rules(&text),
        [
            "deny = 0.0.0.0/0",
            "deny = ::/0",
            "permit = 127.0.0.0/8",
            "permit = 192.168.0.0/16",
            "deny = 192.168.5.0/24",
            "permit = ::1/128",
        ],
        "{text}"
    );
    assert_eq!((stats.bans_written, stats.bans_dropped), (0, 0));
}

#[test]
fn bans_already_covered_by_a_network_deny_use_no_slot() {
    let (text, stats) = render_firewall_acl(&input(
        vec![
            entry("10.0.0.0/8", Zone::Blocked),
            entry("10.1.0.0/16", Zone::Trusted),
            entry("10.1.2.0/24", Zone::Blocked),
        ],
        &["10.1.2.3", "10.1.9.9", "10.200.0.1", "203.0.113.1"],
        &[],
    ));

    assert_eq!(
        rules(&text),
        [
            "deny = 10.0.0.0/8",
            "permit = 10.1.0.0/16",
            "deny = 10.1.2.0/24",
            "deny = 203.0.113.1/32",
        ],
        "{text}"
    );
    assert_eq!((stats.bans_written, stats.bans_dropped), (1, 0));
}

#[test]
fn trusted_only_with_ipv6_only_trusted_networks() {
    let mut acl = input(
        vec![entry("fd00::/8", Zone::Trusted)],
        &[],
        &["2001:db8::5"],
    );
    acl.settings.access.sip = Access::TrustedOnly;

    let (text, _) = render_firewall_acl(&acl);

    assert_eq!(
        rules(&text),
        [
            "deny = 0.0.0.0/0",
            "deny = ::/0",
            "permit = 127.0.0.0/8",
            "permit = fd00::/8",
            "permit = ::1/128",
            "permit = 2001:db8::5/128",
        ],
        "{text}"
    );
}

#[tokio::test]
async fn failed_resolution_keeps_the_last_known_ip_in_the_permits() {
    let cache = HostCache::new();
    let hosts = ["sip.provider.test".to_string()];
    let provider = ip("198.51.100.5");

    // Senza nessun IP noto, un fallimento lascia l'host fuori.
    let none = cache.resolve_with(&hosts, |_| async { None }).await;
    assert!(none.ips.is_empty());
    assert_eq!(none.unresolved, ["sip.provider.test"]);

    let ok = cache
        .resolve_with(&hosts, |_| async move { Some(vec![provider]) })
        .await;
    assert_eq!(ok.ips.into_iter().collect::<Vec<_>>(), [provider]);

    let failed = cache.resolve_with(&hosts, |_| async { None }).await;
    assert!(failed.unresolved.is_empty());
    let mut acl = input(Vec::new(), &[], &[]);
    acl.settings.access.sip = Access::TrustedOnly;
    acl.trunk_ips = failed.ips.into_iter().collect();
    let (text, _) = render_firewall_acl(&acl);
    assert!(text.contains("permit = 198.51.100.5/32\n"), "{text}");
}

// ----------------------------------------------------- con MongoDB ----

async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    provision_tenant(
        &mongo.ctx,
        TenantSlug::parse("acme").unwrap(),
        "acme",
        &EMPTY_SET,
        &[&EMPTY_SET],
    )
    .await
    .unwrap();
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    for number in ["100", "101"] {
        create_extension(&db, number, "Mario Rossi", "acme")
            .await
            .unwrap();
    }
    db
}

async fn pjsip(mongo: &common::TestMongo) -> String {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    std::fs::read_to_string(config.path().join("pjsip.conf")).unwrap()
}

/// Sezione endpoint `acme-{number}` di `pjsip.conf`.
fn endpoint<'t>(pjsip: &'t str, number: &str) -> &'t str {
    let header = format!("[acme-{number}]\ntype = endpoint\n");
    let start = pjsip
        .find(&header)
        .unwrap_or_else(|| panic!("manca {header} in {pjsip}"));
    let body = &pjsip[start + header.len()..];
    &body[..body.find("\n[").unwrap_or(body.len())]
}

#[tokio::test]
async fn extension_with_allowed_networks_gets_deny_all_and_permits() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    db.collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "allowed_networks": ["192.168.77.0/24", "fd00::/8"] } },
        )
        .await
        .unwrap();

    let text = pjsip(&mongo).await;

    let section = endpoint(&text, "100");
    assert!(
        section.contains(
            "deny = 0.0.0.0/0.0.0.0\ndeny = ::/0\npermit = 192.168.77.0/24\npermit = fd00::/8\n"
        ),
        "{section}"
    );
    // Le regole stanno nella sezione dell'endpoint, prima di `auth`.
    assert!(
        section.find("permit = fd00::/8").unwrap() < section.find("auth = ").unwrap(),
        "{section}"
    );
}

#[tokio::test]
async fn extension_without_allowed_networks_is_unchanged() {
    let mongo = common::start().await;
    tenant(&mongo).await;

    let text = pjsip(&mongo).await;

    for number in ["100", "101"] {
        let section = endpoint(&text, number);
        assert!(!section.contains("deny"), "{section}");
        assert!(!section.contains("permit"), "{section}");
    }
    // Nessuna impostazione di sicurezza: nessuna ACL globale.
    assert!(!text.contains("[ygg-firewall]"), "{text}");
}

#[tokio::test]
async fn generated_pjsip_carries_the_firewall_after_the_header() {
    let mongo = common::start().await;
    tenant(&mongo).await;
    let settings = SecuritySettings {
        networks: vec![entry("10.9.0.0/16", Zone::Blocked)],
        ..SecuritySettings::default()
    };
    save_settings(&mongo.ctx.control(), &settings)
        .await
        .unwrap();

    let text = pjsip(&mongo).await;

    let acl = text
        .find("[ygg-firewall]\ntype = acl\ndeny = 10.9.0.0/16\n")
        .unwrap();
    assert!(text.find("[transport-tcp]").unwrap() < acl, "{text}");
    assert!(acl < text.find("[acme-100]").unwrap(), "{text}");
}

#[tokio::test]
async fn trusted_only_sip_permits_the_approved_trunk_host_only() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let options = TrunkOptions {
        auth_mode: TrunkAuthMode::Ip,
        caller_id: None,
    };
    for (name, host) in [("prov", "198.51.100.5"), ("nuovo", "198.51.100.77")] {
        create_trunk_with_options(&db, name, name, host, 5060, "", "", &options)
            .await
            .unwrap();
    }
    // Solo il primo è approvato dalla piattaforma.
    assert!(
        approve_trunk(&db, "prov", "198.51.100.5", 5060)
            .await
            .unwrap()
    );
    let mut settings = SecuritySettings::default();
    settings.access.sip = Access::TrustedOnly;
    save_settings(&mongo.ctx.control(), &settings)
        .await
        .unwrap();

    let text = pjsip(&mongo).await;

    assert!(text.contains("deny = 0.0.0.0/0\n"), "{text}");
    assert!(text.contains("permit = 198.51.100.5/32\n"), "{text}");
    assert!(!text.contains("198.51.100.77/32"), "{text}");
}
