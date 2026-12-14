//! Dominio della sicurezza: reti, zone, impostazioni, blocchi (Fase 2,
//! pezzo 7, Task 2).

use crate::common;

use mongodb::bson::{DateTime, doc, from_document, oid::ObjectId, to_document};
use std::net::IpAddr;
use yggdrasil_db::apply_pending;
use yggdrasil_telephony::extension::Extension;
use yggdrasil_telephony::security::{
    Access, Ban, BanRule, BanScope, Cidr, NetworkEntry, RuleId, RuleSettings, SECURITY_MIGRATIONS,
    SecurityError, SecuritySettings, Service, ServiceAccess, Verdict, Zone, active_bans, admitted,
    ban_duration, ban_history, canonical_ip, insert_ban, last_ban, lift_ban, load_settings,
    save_settings, validate_allowed_networks, verdict,
};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn cidr(text: &str) -> Cidr {
    Cidr::parse(text).unwrap()
}

fn entry(network: &str, zone: Zone) -> NetworkEntry {
    NetworkEntry {
        network: cidr(network),
        zone,
        note: None,
    }
}

#[test]
fn cidr_parses_v4_v6_and_bare_ips() {
    assert_eq!(cidr("10.0.0.0/8").to_string(), "10.0.0.0/8");
    assert_eq!(cidr("192.168.1.7").to_string(), "192.168.1.7/32");
    assert_eq!(cidr("2001:db8::/32").to_string(), "2001:db8::/32");
    assert_eq!(cidr("2001:db8::1").to_string(), "2001:db8::1/128");
    assert!(cidr("10.0.0.0/8").contains(ip("10.200.1.1")));
    assert!(!cidr("10.0.0.0/8").contains(ip("11.0.0.1")));
    assert!(cidr("0.0.0.0/0").contains(ip("203.0.113.9")));
    assert!(!cidr("0.0.0.0/0").contains(ip("2001:db8::1")));
    assert!(cidr("2001:db8::/32").contains(ip("2001:db8:ffff::1")));
    assert_eq!(Cidr::host(ip("1.2.3.4")), cidr("1.2.3.4/32"));
}

#[test]
fn cidr_normalizes_to_the_network() {
    assert_eq!(cidr("10.1.2.3/8").to_string(), "10.0.0.0/8");
    assert_eq!(cidr("192.168.1.77/24"), cidr("192.168.1.0/24"));
    assert_eq!(cidr("2001:db8::ffff/32").to_string(), "2001:db8::/32");
    let json = serde_json::to_string(&cidr("10.1.2.3/8")).unwrap();
    assert_eq!(json, "\"10.0.0.0/8\"");
    let back: Cidr = serde_json::from_str(&json).unwrap();
    assert_eq!(back, cidr("10.0.0.0/8"));
}

#[test]
fn cidr_rejects_bad_prefix_and_garbage() {
    for bad in [
        "",
        "10.0.0.0/33",
        "::1/129",
        "10.0.0.0/",
        "10.0.0.0/-1",
        "10.0.0.0/x",
        "pippo",
        "10.0.0/8",
        "10.0.0.0/8/8",
        " 10.0.0.0/8",
        "300.1.1.1",
    ] {
        assert!(Cidr::parse(bad).is_err(), "{bad:?} doveva essere rifiutato");
    }
    assert!(serde_json::from_str::<Cidr>("\"pippo\"").is_err());
}

#[test]
fn mapped_v6_is_treated_as_v4() {
    assert_eq!(canonical_ip(ip("::ffff:10.1.2.3")), ip("10.1.2.3"));
    assert_eq!(canonical_ip(ip("2001:db8::1")), ip("2001:db8::1"));
    assert!(cidr("10.0.0.0/8").contains(ip("::ffff:10.1.2.3")));
    let networks = [entry("10.0.0.0/8", Zone::Blocked)];
    assert_eq!(
        verdict(ip("::ffff:10.1.2.3"), &networks, &[], false),
        Verdict::Blocked
    );
}

#[test]
fn longest_prefix_wins_and_trusted_wins_ties() {
    let networks = [
        entry("10.1.0.0/16", Zone::Trusted),
        entry("10.1.2.3/32", Zone::Blocked),
    ];
    assert_eq!(
        verdict(ip("10.1.2.3"), &networks, &[], false),
        Verdict::Blocked
    );
    assert_eq!(
        verdict(ip("10.1.9.9"), &networks, &[], false),
        Verdict::Trusted
    );
    let networks = [
        entry("10.0.0.0/8", Zone::Blocked),
        entry("10.1.2.3/32", Zone::Trusted),
    ];
    assert_eq!(
        verdict(ip("10.1.2.3"), &networks, &[], false),
        Verdict::Trusted
    );
    assert_eq!(
        verdict(ip("10.9.9.9"), &networks, &[], false),
        Verdict::Blocked
    );
    let tie = [
        entry("10.0.0.0/8", Zone::Blocked),
        entry("10.0.0.0/8", Zone::Trusted),
    ];
    assert_eq!(verdict(ip("10.1.1.1"), &tie, &[], false), Verdict::Trusted);
    assert_eq!(verdict(ip("11.1.1.1"), &tie, &[], false), Verdict::Neutral);
    assert_eq!(verdict(ip("11.1.1.1"), &tie, &[], true), Verdict::Blocked);
}

#[test]
fn ban_never_overrides_trusted() {
    let networks = [entry("10.0.0.0/8", Zone::Trusted)];
    assert_eq!(
        verdict(ip("10.1.1.1"), &networks, &[], true),
        Verdict::Trusted
    );
    let implicit = [cidr("203.0.113.5/32")];
    assert_eq!(
        verdict(ip("203.0.113.5"), &[], &implicit, true),
        Verdict::Trusted
    );
}

#[test]
fn loopback_is_always_trusted() {
    let networks = [
        entry("127.0.0.0/8", Zone::Blocked),
        entry("::1/128", Zone::Blocked),
    ];
    assert_eq!(
        verdict(ip("127.0.0.1"), &networks, &[], true),
        Verdict::Trusted
    );
    assert_eq!(verdict(ip("::1"), &networks, &[], true), Verdict::Trusted);
    assert_eq!(verdict(ip("127.9.9.9"), &[], &[], false), Verdict::Trusted);
}

#[test]
fn trunk_hosts_do_not_open_trusted_only_web() {
    let trunk = [cidr("203.0.113.5/32")];
    let access = ServiceAccess {
        sip: Access::TrustedOnly,
        web_tenant: Access::TrustedOnly,
        web_platform: Access::TrustedOnly,
        provisioning: Access::TrustedOnly,
    };
    let host = ip("203.0.113.5");
    assert!(admitted(host, Service::Sip, &access, &[], &trunk, false));
    assert!(!admitted(
        host,
        Service::WebTenant,
        &access,
        &[],
        &trunk,
        false
    ));
    assert!(!admitted(
        host,
        Service::WebPlatform,
        &access,
        &[],
        &trunk,
        false
    ));
    assert!(admitted(
        ip("127.0.0.1"),
        Service::WebTenant,
        &access,
        &[],
        &trunk,
        false
    ));
    let networks = [entry("198.51.100.0/24", Zone::Trusted)];
    assert!(admitted(
        ip("198.51.100.7"),
        Service::WebTenant,
        &access,
        &networks,
        &trunk,
        false
    ));
    assert!(!admitted(
        ip("192.0.2.1"),
        Service::Sip,
        &access,
        &networks,
        &trunk,
        false
    ));
    // «tutti»: ammesso salvo zona bloccata o blocco.
    let open = ServiceAccess::default();
    assert!(admitted(
        ip("192.0.2.1"),
        Service::Sip,
        &open,
        &networks,
        &trunk,
        false
    ));
    assert!(!admitted(
        ip("192.0.2.1"),
        Service::Sip,
        &open,
        &networks,
        &trunk,
        true
    ));
    let blocked = [entry("192.0.2.0/24", Zone::Blocked)];
    assert!(!admitted(
        ip("192.0.2.1"),
        Service::WebTenant,
        &open,
        &blocked,
        &[],
        false
    ));
}

#[test]
fn ban_duration_doubles_up_to_the_max() {
    assert_eq!(ban_duration(3600, 604_800, 0), 3600);
    assert_eq!(ban_duration(3600, 604_800, 1), 7200);
    assert_eq!(ban_duration(3600, 604_800, 3), 28_800);
    assert_eq!(ban_duration(3600, 604_800, 8), 604_800);
    assert_eq!(ban_duration(3600, 604_800, 63), 604_800);
    assert_eq!(ban_duration(3600, 604_800, 64), 604_800);
    assert_eq!(ban_duration(3600, 604_800, u32::MAX), 604_800);
    assert_eq!(ban_duration(u64::MAX, u64::MAX - 1, 5), u64::MAX - 1);
}

#[test]
fn service_access_without_provisioning_field_is_tutti() {
    let stored = serde_json::json!({
        "sip": "solo_fidate",
        "web_tenant": "tutti",
        "web_piattaforma": "solo_fidate"
    });
    let access: ServiceAccess = serde_json::from_value(stored).unwrap();
    assert_eq!(access.provisioning, Access::All);
    assert_eq!(access.get(Service::Provisioning), Access::All);
    assert_eq!(access.sip, Access::TrustedOnly);
    assert_eq!(
        serde_json::to_value(Service::Provisioning).unwrap(),
        "provisioning"
    );
}

#[test]
fn settings_without_prov_scan_get_the_default() {
    let stored =
        serde_json::json!({ "web_login": {"enabled": false, "threshold": 7, "window_min": 3} });
    let s: SecuritySettings = serde_json::from_value(stored).unwrap();
    assert_eq!(
        s.prov_scan,
        RuleSettings {
            enabled: true,
            threshold: 10,
            window_min: 10
        }
    );
    assert_eq!(s.web_login.threshold, 7);
    assert_eq!(s.rule(RuleId::ProvScan), &s.prov_scan);
    assert_eq!(serde_json::to_value(RuleId::ProvScan).unwrap(), "prov_scan");
    assert_eq!(
        serde_json::to_value(BanRule::ProvScan).unwrap(),
        "prov_scan"
    );
    let mut bad = SecuritySettings::default();
    bad.prov_scan.threshold = 0;
    assert_eq!(bad.validate(), Err(SecurityError::Threshold("prov_scan")));
    bad.prov_scan.threshold = 10;
    bad.prov_scan.window_min = 1441;
    assert_eq!(bad.validate(), Err(SecurityError::Window("prov_scan")));
}

#[test]
fn trusted_only_provisioning_does_not_touch_web_tenant() {
    let access = ServiceAccess {
        provisioning: Access::TrustedOnly,
        ..ServiceAccess::default()
    };
    let outside = ip("198.51.100.9");
    assert!(!admitted(
        outside,
        Service::Provisioning,
        &access,
        &[],
        &[],
        false
    ));
    assert!(admitted(
        outside,
        Service::WebTenant,
        &access,
        &[],
        &[],
        false
    ));
    assert!(admitted(
        ip("127.0.0.1"),
        Service::Provisioning,
        &access,
        &[],
        &[],
        false
    ));

    let access = ServiceAccess {
        web_tenant: Access::TrustedOnly,
        ..ServiceAccess::default()
    };
    assert!(!admitted(
        outside,
        Service::WebTenant,
        &access,
        &[],
        &[],
        false
    ));
    assert!(admitted(
        outside,
        Service::Provisioning,
        &access,
        &[],
        &[],
        false
    ));
}

#[test]
fn settings_default_matches_the_spec() {
    let s = SecuritySettings::default();
    assert!(s.networks.is_empty());
    assert_eq!(s.access, ServiceAccess::default());
    assert_eq!(s.access.sip, Access::All);
    assert_eq!(s.access.web_tenant, Access::All);
    assert_eq!(s.access.web_platform, Access::All);
    assert_eq!(
        s.sip_password,
        RuleSettings {
            enabled: true,
            threshold: 5,
            window_min: 10
        }
    );
    assert_eq!(
        s.sip_scan,
        RuleSettings {
            enabled: true,
            threshold: 3,
            window_min: 10
        }
    );
    assert_eq!(
        s.web_login,
        RuleSettings {
            enabled: true,
            threshold: 10,
            window_min: 10
        }
    );
    assert_eq!(s.access.provisioning, Access::All);
    assert_eq!(
        s.prov_scan,
        RuleSettings {
            enabled: true,
            threshold: 10,
            window_min: 10
        }
    );
    assert_eq!(s.ban_base_s, 3600);
    assert_eq!(s.ban_max_s, 7 * 86_400);
    assert_eq!(s.recidive_s, 86_400);
    assert!(s.validate().is_ok());
    let json = serde_json::to_value(s.access).unwrap();
    assert_eq!(json["sip"], "tutti");
    assert_eq!(json["web_piattaforma"], "tutti");
    assert_eq!(serde_json::to_value(Zone::Trusted).unwrap(), "fidata");
    assert_eq!(serde_json::to_value(Zone::Blocked).unwrap(), "bloccata");
    assert_eq!(
        serde_json::to_value(Access::TrustedOnly).unwrap(),
        "solo_fidate"
    );
    assert_eq!(
        serde_json::to_value(Service::WebPlatform).unwrap(),
        "web_piattaforma"
    );
    assert_eq!(serde_json::to_value(BanScope::All).unwrap(), "tutti");
    assert_eq!(serde_json::to_value(BanRule::Manual).unwrap(), "manuale");
    assert!(BanScope::Sip.covers_sip() && !BanScope::Sip.covers_web());
    assert!(BanScope::Web.covers_web() && !BanScope::Web.covers_sip());
    assert!(BanScope::All.covers_sip() && BanScope::All.covers_web());
}

#[test]
fn settings_limits_are_enforced() {
    let ok = |f: &dyn Fn(&mut SecuritySettings)| {
        let mut s = SecuritySettings::default();
        f(&mut s);
        s.validate().is_ok()
    };
    assert!(ok(&|s| s.sip_password.threshold = 1));
    assert!(ok(&|s| s.sip_password.threshold = 1000));
    assert!(!ok(&|s| s.sip_password.threshold = 0));
    assert!(!ok(&|s| s.sip_scan.threshold = 1001));
    assert!(!ok(&|s| s.web_login.threshold = 0));
    assert!(ok(&|s| s.web_login.window_min = 1440));
    assert!(!ok(&|s| s.web_login.window_min = 0));
    assert!(!ok(&|s| s.sip_scan.window_min = 1441));
    assert!(ok(&|s| s.ban_base_s = 60));
    assert!(!ok(&|s| s.ban_base_s = 59));
    assert!(ok(&|s| s.ban_base_s = 604_800));
    assert!(!ok(&|s| s.ban_base_s = 604_801));
    assert!(ok(&|s| s.ban_max_s = 3600));
    assert!(!ok(&|s| s.ban_max_s = 3599));
    assert!(ok(&|s| s.ban_max_s = 2_592_000));
    assert!(!ok(&|s| s.ban_max_s = 2_592_001));
    assert!(ok(&|s| s.recidive_s = 3600));
    assert!(!ok(&|s| s.recidive_s = 3599));
    assert!(!ok(&|s| s.recidive_s = 2_592_001));
    // La durata base non supera la massima (uguale sì).
    assert!(ok(&|s| {
        s.ban_base_s = 7200;
        s.ban_max_s = 7200;
    }));
    let mut s = SecuritySettings {
        ban_base_s: 604_800,
        ban_max_s: 3600,
        ..Default::default()
    };
    assert!(matches!(s.validate(), Err(SecurityError::BanBaseAboveMax)));
    s.ban_max_s = 604_800;
    assert!(s.validate().is_ok());
    // Una regola spenta con valori fuori limite non passa comunque.
    assert!(!ok(&|s| {
        s.sip_scan.enabled = false;
        s.sip_scan.threshold = 0;
    }));
    let many = |n: usize| {
        let s = SecuritySettings {
            networks: (0..n)
                .map(|i| entry(&format!("10.{}.{}.0/24", i / 256, i % 256), Zone::Trusted))
                .collect(),
            ..Default::default()
        };
        s.validate().is_ok()
    };
    assert!(many(1000));
    assert!(!many(1001));
}

#[test]
fn duplicate_networks_are_rejected() {
    let with = |networks| SecuritySettings {
        networks,
        ..Default::default()
    };
    assert!(
        with(vec![
            entry("10.0.0.0/8", Zone::Trusted),
            entry("10.9.9.9/8", Zone::Blocked),
        ])
        .validate()
        .is_err()
    );
    assert!(
        with(vec![
            entry("10.0.0.0/8", Zone::Trusted),
            entry("10.0.0.0/16", Zone::Blocked),
        ])
        .validate()
        .is_ok()
    );
}

#[test]
fn note_over_200_chars_is_rejected() {
    let with_note = |chars| {
        let mut e = entry("10.0.0.0/8", Zone::Trusted);
        e.note = Some("è".repeat(chars));
        SecuritySettings {
            networks: vec![e],
            ..Default::default()
        }
    };
    assert!(with_note(200).validate().is_ok());
    assert!(with_note(201).validate().is_err());
}

#[test]
fn old_extension_documents_read_without_allowed_networks() {
    let extension = Extension {
        number: "100".into(),
        display_name: "Uno".into(),
        sip_username: "acme-100".into(),
        sip_password: "x".into(),
        class_of_service: None,
        outbound_caller_id: None,
        max_devices: 1,
        mobile: None,
        hot_desk: false,
        pin_hash: None,
        occupant: None,
        follow_me: None,
        can_record_sounds: false,
        vm_on_no_answer: true,
        vm_on_busy: true,
        vm_on_unavailable: true,
        vm_ring_s: 20,
        record_mode: Default::default(),
        record_on_demand: false,
        allowed_networks: vec!["10.0.0.0/8".into()],
        encryption: Default::default(),
        user_id: None,
        webrtc: None,
        created_at: DateTime::from_millis(0),
    };
    let mut stored = to_document(&extension).unwrap();
    assert!(stored.contains_key("allowed_networks"));
    stored.remove("allowed_networks");
    let back: Extension = from_document(stored).unwrap();
    assert!(back.allowed_networks.is_empty());
}

#[test]
fn allowed_networks_over_20_are_rejected() {
    let nets = |n: usize| -> Vec<String> { (0..n).map(|i| format!("10.0.{i}.0/24")).collect() };
    assert_eq!(validate_allowed_networks(&nets(20)).unwrap().len(), 20);
    assert!(validate_allowed_networks(&nets(21)).is_err());
    assert!(validate_allowed_networks(&["pippo".to_string()]).is_err());
    let parsed = validate_allowed_networks(&["10.1.2.3/8".to_string()]).unwrap();
    assert_eq!(parsed[0].to_string(), "10.0.0.0/8");
    assert!(validate_allowed_networks(&[]).unwrap().is_empty());
}

fn ban(ip: &str, scope: BanScope, start_ms: i64, end_ms: i64) -> Ban {
    Ban {
        id: ObjectId::new(),
        ip: ip.to_string(),
        rule: BanRule::SipPassword,
        scope,
        start: DateTime::from_millis(start_ms),
        end: DateTime::from_millis(end_ms),
        purge_at: DateTime::from_millis(end_ms + 30 * 86_400_000),
        recidive: 0,
        by: None,
    }
}

#[tokio::test]
async fn bans_round_trip_and_active_filters_by_end() {
    let mongo = common::start().await;
    let control = mongo.ctx.control();
    apply_pending(&control, &SECURITY_MIGRATIONS).await.unwrap();

    // Impostazioni: documento assente = predefinite; salvate, tornano uguali.
    assert_eq!(
        load_settings(&control).await.unwrap(),
        SecuritySettings::default()
    );
    let mut settings = SecuritySettings {
        networks: vec![NetworkEntry {
            network: cidr("10.0.0.0/8"),
            zone: Zone::Trusted,
            note: Some("ufficio".into()),
        }],
        ..Default::default()
    };
    settings.access.web_platform = Access::TrustedOnly;
    settings.sip_scan.threshold = 7;
    save_settings(&control, &settings).await.unwrap();
    assert_eq!(load_settings(&control).await.unwrap(), settings);
    settings.sip_scan.threshold = 0;
    assert!(save_settings(&control, &settings).await.is_err());
    assert_eq!(load_settings(&control).await.unwrap().sip_scan.threshold, 7);

    let now = 1_000_000_000_000_i64;
    let old = ban(
        "198.51.100.1",
        BanScope::Sip,
        now - 7_200_000,
        now - 3_600_000,
    );
    let first = ban(
        "198.51.100.2",
        BanScope::Sip,
        now - 3_600_000,
        now + 3_600_000,
    );
    let mut second = ban("198.51.100.3", BanScope::All, now - 1_000, now + 7_200_000);
    second.rule = BanRule::Manual;
    second.by = Some("admin".into());
    for b in [&old, &first, &second] {
        insert_ban(&control, b).await.unwrap();
    }
    let at = DateTime::from_millis(now);
    let active = active_bans(&control, at).await.unwrap();
    assert_eq!(active, vec![second.clone(), first.clone()]);

    let last = last_ban(&control, "198.51.100.1", BanScope::Sip)
        .await
        .unwrap();
    assert_eq!(last, Some(old.clone()));
    assert_eq!(
        last_ban(&control, "198.51.100.1", BanScope::Web)
            .await
            .unwrap(),
        None
    );

    let lifted = lift_ban(&control, first.id, at).await.unwrap().unwrap();
    assert_eq!(lifted.end, at);
    assert_eq!(
        active_bans(&control, at).await.unwrap(),
        vec![second.clone()]
    );
    assert!(lift_ban(&control, first.id, at).await.unwrap().is_none());
    assert!(
        lift_ban(&control, ObjectId::new(), at)
            .await
            .unwrap()
            .is_none()
    );

    let history = ban_history(&control, DateTime::from_millis(now - 4_000_000))
        .await
        .unwrap();
    let ips: Vec<&str> = history.iter().map(|b| b.ip.as_str()).collect();
    assert_eq!(ips, ["198.51.100.3", "198.51.100.2"]);
}

#[tokio::test]
async fn security_migrations_create_ttl_index() {
    let mongo = common::start().await;
    let control = mongo.ctx.control();
    assert_eq!(
        apply_pending(&control, &SECURITY_MIGRATIONS).await.unwrap(),
        vec![1]
    );
    assert!(
        apply_pending(&control, &SECURITY_MIGRATIONS)
            .await
            .unwrap()
            .is_empty()
    );

    let bans = control.collection::<mongodb::bson::Document>("security_bans");
    let indexes = futures_collect(&bans).await;
    let ttl = indexes
        .iter()
        .find(|i| i.keys == doc! { "purge_at": 1 })
        .expect("indice TTL");
    assert_eq!(
        ttl.options.as_ref().and_then(|o| o.expire_after),
        Some(std::time::Duration::ZERO)
    );
    assert!(
        indexes
            .iter()
            .any(|i| i.keys == doc! { "ip": 1, "scope": 1, "end": 1 })
    );
    assert!(indexes.iter().any(|i| i.keys == doc! { "end": 1 }));
    let audit = control.collection::<mongodb::bson::Document>("platform_audit");
    assert!(
        futures_collect(&audit)
            .await
            .iter()
            .any(|i| i.keys == doc! { "at": 1 })
    );

    yggdrasil_db::rollback_to(&control, &SECURITY_MIGRATIONS, 0)
        .await
        .unwrap();
    assert_eq!(futures_collect(&bans).await.len(), 1);
}

async fn futures_collect(
    coll: &mongodb::Collection<mongodb::bson::Document>,
) -> Vec<mongodb::IndexModel> {
    use futures::TryStreamExt;
    coll.list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap_or_default()
}

#[test]
fn extension_and_trunk_documents_without_new_fields_read_defaults() {
    use yggdrasil_telephony::sip_tls::{Encryption, TrunkTransport};
    use yggdrasil_telephony::trunk::Trunk;
    let ext = doc! {
        "_id": "100", "display_name": "Uno", "sip_username": "acme-100",
        "sip_password": "x", "created_at": DateTime::from_millis(0),
    };
    let ext: Extension = from_document(ext).unwrap();
    assert_eq!(ext.encryption, Encryption::Nessuna);
    let trunk = doc! {
        "_id": "t", "display_name": "T", "host": "h", "port": 5060,
        "username": "", "password": "", "created_at": DateTime::from_millis(0),
    };
    let trunk: Trunk = from_document(trunk).unwrap();
    assert_eq!(trunk.transport, TrunkTransport::Udp);
    assert_eq!(trunk.encryption, Encryption::Nessuna);
}
