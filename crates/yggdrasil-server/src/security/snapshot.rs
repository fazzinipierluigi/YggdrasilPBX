//! Istantanea in memoria di reti, accesso e blocchi, letta a ogni richiesta
//! dal firewall HTTP. Si ricostruisce a ogni modifica.

use crate::services::ServiceError;
use crate::tenant::AppState;
use std::collections::HashSet;
use std::net::IpAddr;
use yggdrasil_telephony::security::{
    Access, Ban, Cidr, NetworkEntry, SecuritySettings, Service, ServiceAccess, active_bans,
    admitted, canonical_ip, load_settings,
};

/// Reti, accesso per servizio, host dei trunk e IP con un blocco web attivo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirewallSnapshot {
    pub networks: Vec<NetworkEntry>,
    pub access: ServiceAccess,
    /// Host dei trunk approvati (zone implicite fidate, solo per SIP).
    pub implicit_trusted_sip: Vec<Cidr>,
    /// IP con un blocco attivo di ambito `web` o `tutti`.
    pub web_bans: HashSet<IpAddr>,
    /// Impostazioni intere: soglie e finestre del rilevamento.
    pub settings: SecuritySettings,
}

impl FirewallSnapshot {
    /// Costruisce l'istantanea da impostazioni, blocchi attivi e IP dei trunk.
    /// I blocchi con un IP illeggibile si ignorano.
    pub fn build(settings: &SecuritySettings, bans: &[Ban], trunk_ips: &[IpAddr]) -> Self {
        Self {
            networks: settings.networks.clone(),
            access: settings.access,
            implicit_trusted_sip: trunk_ips.iter().map(|ip| Cidr::host(*ip)).collect(),
            web_bans: bans
                .iter()
                .filter(|ban| ban.scope.covers_web())
                .filter_map(|ban| ban.ip.parse::<IpAddr>().ok())
                .map(canonical_ip)
                .collect(),
            settings: settings.clone(),
        }
    }

    /// `ip` può usare il servizio web `service` (`WebTenant`, `WebPlatform` o `Provisioning`)?
    pub fn web_admitted(&self, ip: IpAddr, service: Service) -> bool {
        let ip = canonical_ip(ip);
        admitted(
            ip,
            service,
            &self.access,
            &self.networks,
            &[],
            self.web_bans.contains(&ip),
        )
    }

    /// `ip` può usare SIP? Considera reti, «solo fidate» e host dei trunk; i
    /// blocchi SIP li applica l'ACL di Asterisk, non questa istantanea.
    pub fn sip_admitted(&self, ip: IpAddr) -> bool {
        admitted(
            ip,
            Service::Sip,
            &self.access,
            &self.networks,
            &self.implicit_trusted_sip,
            false,
        )
    }

    /// `true` se «solo fidate» è attivo per `service`.
    pub fn is_trusted_only(&self, service: Service) -> bool {
        self.access.get(service) == Access::TrustedOnly
    }
}

/// Rilegge impostazioni e blocchi attivi dal DB di controllo, prende gli IP
/// dei trunk da `runtime` e sostituisce l'istantanea condivisa.
pub async fn rebuild_snapshot(state: &AppState) -> Result<(), ServiceError> {
    let control = state.mongo.control();
    let settings = load_settings(&control)
        .await
        .map_err(ServiceError::internal)?;
    let bans = active_bans(&control, mongodb::bson::DateTime::now())
        .await
        .map_err(ServiceError::internal)?;
    let trunk_ips = state.security.trunk_ips();
    state
        .security
        .replace(FirewallSnapshot::build(&settings, &bans, &trunk_ips));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{DateTime, oid::ObjectId};
    use yggdrasil_telephony::security::{BanRule, BanScope, Zone};

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn ban(ip: &str, scope: BanScope) -> Ban {
        Ban {
            id: ObjectId::new(),
            ip: ip.to_string(),
            rule: BanRule::Manual,
            scope,
            start: DateTime::now(),
            end: DateTime::now(),
            purge_at: DateTime::now(),
            recidive: 0,
            by: None,
        }
    }

    fn entry(network: &str, zone: Zone) -> NetworkEntry {
        NetworkEntry {
            network: Cidr::parse(network).unwrap(),
            zone,
            note: None,
        }
    }

    #[test]
    fn only_web_and_all_scopes_land_in_web_bans() {
        let bans = [
            ban("198.51.100.1", BanScope::Web),
            ban("198.51.100.2", BanScope::All),
            ban("198.51.100.3", BanScope::Sip),
            ban("::ffff:198.51.100.4", BanScope::Web),
            ban("non-un-ip", BanScope::Web),
        ];
        let snapshot = FirewallSnapshot::build(&SecuritySettings::default(), &bans, &[]);
        let expected: HashSet<IpAddr> = ["198.51.100.1", "198.51.100.2", "198.51.100.4"]
            .into_iter()
            .map(ip)
            .collect();
        assert_eq!(snapshot.web_bans, expected);
    }

    #[test]
    fn web_ban_blocks_web_but_sip_admission_ignores_it() {
        let snapshot = FirewallSnapshot::build(
            &SecuritySettings::default(),
            &[ban("198.51.100.1", BanScope::Web)],
            &[],
        );
        assert!(!snapshot.web_admitted(ip("198.51.100.1"), Service::WebTenant));
        assert!(!snapshot.web_admitted(ip("::ffff:198.51.100.1"), Service::WebPlatform));
        assert!(snapshot.sip_admitted(ip("198.51.100.1")));
        assert!(snapshot.web_admitted(ip("198.51.100.2"), Service::WebTenant));
    }

    #[test]
    fn web_ban_blocks_provisioning_too() {
        let snapshot = FirewallSnapshot::build(
            &SecuritySettings::default(),
            &[ban("198.51.100.1", BanScope::Web)],
            &[],
        );
        assert!(!snapshot.web_admitted(ip("198.51.100.1"), Service::Provisioning));
        assert!(snapshot.web_admitted(ip("198.51.100.2"), Service::Provisioning));
    }

    #[test]
    fn a_ban_never_touches_a_trusted_network() {
        let settings = SecuritySettings {
            networks: vec![entry("198.51.100.0/24", Zone::Trusted)],
            ..SecuritySettings::default()
        };
        let snapshot =
            FirewallSnapshot::build(&settings, &[ban("198.51.100.1", BanScope::All)], &[]);
        assert!(snapshot.web_admitted(ip("198.51.100.1"), Service::WebTenant));
    }

    #[test]
    fn trusted_only_admits_loopback_and_trusted_networks_only() {
        let mut settings = SecuritySettings {
            networks: vec![entry("192.0.2.0/24", Zone::Trusted)],
            ..SecuritySettings::default()
        };
        settings.access.web_platform = Access::TrustedOnly;
        let snapshot = FirewallSnapshot::build(&settings, &[], &[]);
        assert!(snapshot.web_admitted(ip("192.0.2.9"), Service::WebPlatform));
        assert!(snapshot.web_admitted(ip("127.0.0.1"), Service::WebPlatform));
        assert!(!snapshot.web_admitted(ip("198.51.100.9"), Service::WebPlatform));
        // Gli altri servizi restano aperti.
        assert!(snapshot.web_admitted(ip("198.51.100.9"), Service::WebTenant));
    }

    #[test]
    fn trunk_hosts_count_only_for_sip() {
        let mut settings = SecuritySettings::default();
        settings.access.sip = Access::TrustedOnly;
        settings.access.web_tenant = Access::TrustedOnly;
        let snapshot = FirewallSnapshot::build(&settings, &[], &[ip("203.0.113.50")]);
        assert!(snapshot.sip_admitted(ip("203.0.113.50")));
        assert!(!snapshot.sip_admitted(ip("203.0.113.51")));
        assert!(!snapshot.web_admitted(ip("203.0.113.50"), Service::WebTenant));
    }
}
