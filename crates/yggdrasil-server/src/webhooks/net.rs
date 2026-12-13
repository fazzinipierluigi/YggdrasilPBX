//! Rete in uscita dei webhook (spec §11): classi degli indirizzi, reti
//! aperte dalla piattaforma, politica di destinazione e client per tenant.
//!
//! Il Task 1 scrive la parte pura (`classify`, `admitted`, `check_addresses`,
//! `origin`) e i gusci delle strutture condivise ([`DestinationPolicy`],
//! [`ClientCache`]); il risolutore, la costruzione dei client e l'invio sono
//! del Task 2, che qui sotto aggiunge solo codice nuovo.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use yggdrasil_telephony::security::Cidr;

/// Classe di un indirizzo di destinazione (§11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressClass {
    /// Mai raggiungibile, nemmeno con una rete aperta.
    Forbidden,
    /// Raggiungibile solo in una rete aperta per il tenant.
    Internal,
    /// Raggiungibile (con HTTPS).
    Public,
}

/// Rete interna aperta dalla piattaforma: per tutti i tenant (`tenants:
/// None`) o per quelli elencati.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenNetwork {
    pub network: Cidr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenants: Option<Vec<String>>,
}

/// Perché una destinazione non è ammessa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationError {
    /// Un indirizzo non è ammesso per il tenant (`blocked_address`).
    Blocked,
    /// `http://` verso un indirizzo che non è interno e aperto
    /// (`insecure_url`).
    Insecure,
}

/// Politica di destinazione iniettabile nello stato condiviso (§11.5). In
/// produzione è vuota; con `test-fixtures` (o nei test del crate) i test
/// ammettono il loopback, aggiungono una radice TLS di prova e risolvono i
/// nomi a mano.
#[derive(Clone, Default)]
pub struct DestinationPolicy {
    /// Il loopback conta come rete interna aperta per ogni tenant, anche per
    /// `http://`. Non apre gli altri indirizzi `forbidden`.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub allow_loopback: bool,
    /// Radice (PEM) da fidare oltre al verificatore della piattaforma.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub extra_root_pem: Option<Arc<Vec<u8>>>,
    /// Risoluzione dei nomi a mano: `None` come risposta lascia il
    /// risolutore del sistema.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[allow(clippy::type_complexity)]
    pub lookup: Option<Arc<dyn Fn(&str) -> Option<Vec<IpAddr>> + Send + Sync>>,
}

/// Client `reqwest` per (tenant, schema), costruiti alla prima richiesta.
/// Guscio del Task 1: la costruzione e `client_for` sono del Task 2.
#[derive(Clone, Default)]
pub struct ClientCache {
    #[allow(dead_code)]
    pub(crate) clients: Arc<Mutex<HashMap<(String, bool), reqwest::Client>>>,
}

/// Coefficienti di una rete IPv4: base e lunghezza del prefisso.
type V4Net = (Ipv4Addr, u8);
/// Coefficienti di una rete IPv6: base e lunghezza del prefisso.
type V6Net = (Ipv6Addr, u8);

const V4_FORBIDDEN: &[V4Net] = &[
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(255, 255, 255, 255), 32),
];

const V4_INTERNAL: &[V4Net] = &[
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];

const V6_FORBIDDEN: &[V6Net] = &[
    (Ipv6Addr::UNSPECIFIED, 128),
    (Ipv6Addr::LOCALHOST, 128),
    (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8),
    // Teredo.
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32),
];

const V6_INTERNAL: &[V6Net] = &[
    (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
    (Ipv6Addr::new(0xfec0, 0, 0, 0, 0, 0, 0, 0), 10),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64),
];

fn in_v4(ip: Ipv4Addr, nets: &[V4Net]) -> bool {
    nets.iter().any(|(base, prefix)| {
        let mask = u32::MAX.checked_shl(32 - u32::from(*prefix)).unwrap_or(0);
        u32::from(ip) & mask == u32::from(*base)
    })
}

fn in_v6(ip: Ipv6Addr, nets: &[V6Net]) -> bool {
    nets.iter().any(|(base, prefix)| {
        let mask = u128::MAX.checked_shl(128 - u32::from(*prefix)).unwrap_or(0);
        u128::from(ip) & mask == u128::from(*base)
    })
}

/// L'IPv4 contenuto in un IPv6 mappato (`::ffff:0:0/96`), NAT64
/// (`64:ff9b::/96`) o 6to4 (`2002::/16`).
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let segments = ip.segments();
    let octets = ip.octets();
    if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return Some(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ));
    }
    if segments[0] == 0x2002 {
        return Some(Ipv4Addr::new(octets[2], octets[3], octets[4], octets[5]));
    }
    None
}

/// Classe di un indirizzo (tabella del §11.1). Un IPv6 che contiene un IPv4
/// prende la classe dell'IPv4.
pub fn classify(ip: IpAddr) -> AddressClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => match embedded_v4(v6) {
            Some(v4) => classify_v4(v4),
            None if in_v6(v6, V6_FORBIDDEN) => AddressClass::Forbidden,
            None if in_v6(v6, V6_INTERNAL) => AddressClass::Internal,
            None => AddressClass::Public,
        },
    }
}

fn classify_v4(ip: Ipv4Addr) -> AddressClass {
    if in_v4(ip, V4_FORBIDDEN) {
        AddressClass::Forbidden
    } else if in_v4(ip, V4_INTERNAL) {
        AddressClass::Internal
    } else {
        AddressClass::Public
    }
}

/// Esito del controllo di un indirizzo per un tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    /// Non ammesso.
    Denied,
    /// Ammesso perché interno in una rete aperta (o loopback di prova):
    /// va bene anche in chiaro.
    OpenInternal,
    /// Pubblico: solo HTTPS.
    Public,
}

/// L'indirizzo (o l'IPv4 che contiene) sta in una rete aperta per `tenant`.
fn in_open_network(ip: IpAddr, tenant: &str, networks: &[OpenNetwork]) -> bool {
    let embedded = match ip {
        IpAddr::V6(v6) => embedded_v4(v6).map(IpAddr::V4),
        IpAddr::V4(_) => None,
    };
    networks.iter().any(|open| {
        open.tenants
            .as_ref()
            .is_none_or(|list| list.iter().any(|t| t == tenant))
            && (open.network.contains(ip) || embedded.is_some_and(|v4| open.network.contains(v4)))
    })
}

/// Il loopback della politica dei test; sempre `false` in produzione.
fn test_loopback(ip: IpAddr, policy: &DestinationPolicy) -> bool {
    #[cfg(any(test, feature = "test-fixtures"))]
    {
        let loopback = match ip {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || embedded_v4(v6).is_some_and(|v4| v4.is_loopback())
            }
        };
        policy.allow_loopback && loopback
    }
    #[cfg(not(any(test, feature = "test-fixtures")))]
    {
        let _ = (ip, policy);
        false
    }
}

fn admission(
    ip: IpAddr,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> Admission {
    if test_loopback(ip, policy) {
        return Admission::OpenInternal;
    }
    match classify(ip) {
        AddressClass::Forbidden => Admission::Denied,
        AddressClass::Internal if in_open_network(ip, tenant, networks) => Admission::OpenInternal,
        AddressClass::Internal => Admission::Denied,
        AddressClass::Public => Admission::Public,
    }
}

/// `ip` è una destinazione ammessa per `tenant`: `Public` sì, `Internal` solo
/// in una rete aperta per il tenant (o per tutti), `Forbidden` mai (salvo il
/// loopback della politica dei test).
pub fn admitted(
    ip: IpAddr,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> bool {
    admission(ip, tenant, networks, policy) != Admission::Denied
}

/// Controlla tutti gli indirizzi di una destinazione. Prima `Blocked` se anche
/// uno solo non è ammesso (nessun filtro silenzioso: una risposta mista è
/// sospetta; con nessun indirizzo non c'è dove connettersi), poi `Insecure`
/// se `!https` e un indirizzo non è interno e aperto.
pub fn check_addresses(
    addrs: &[IpAddr],
    https: bool,
    tenant: &str,
    networks: &[OpenNetwork],
    policy: &DestinationPolicy,
) -> Result<(), DestinationError> {
    if addrs.is_empty() {
        return Err(DestinationError::Blocked);
    }
    let admissions: Vec<Admission> = addrs
        .iter()
        .map(|ip| admission(*ip, tenant, networks, policy))
        .collect();
    if admissions.contains(&Admission::Denied) {
        return Err(DestinationError::Blocked);
    }
    if !https && admissions.contains(&Admission::Public) {
        return Err(DestinationError::Insecure);
    }
    Ok(())
}

/// Origine di un URL (`schema://host[:porta]`): l'unica parte che finisce nei
/// log e nell'audit, mai credenziali, percorso, query né frammento.
pub fn origin(url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::security::Cidr;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn net(cidr: &str, tenants: Option<&[&str]>) -> OpenNetwork {
        OpenNetwork {
            network: Cidr::parse(cidr).unwrap(),
            tenants: tenants.map(|list| list.iter().map(|t| (*t).to_string()).collect()),
        }
    }

    /// Una riga per ogni rete del §11.1: primo e ultimo indirizzo nella classe
    /// attesa, più un indirizzo pubblico per famiglia.
    #[test]
    fn classify_table() {
        use AddressClass::{Forbidden, Internal, Public};
        let rows: &[(&str, &str, AddressClass)] = &[
            ("0.0.0.0", "0.255.255.255", Forbidden),
            ("127.0.0.0", "127.255.255.255", Forbidden),
            ("169.254.0.0", "169.254.255.255", Forbidden),
            ("224.0.0.0", "239.255.255.255", Forbidden),
            ("255.255.255.255", "255.255.255.255", Forbidden),
            ("10.0.0.0", "10.255.255.255", Internal),
            ("172.16.0.0", "172.31.255.255", Internal),
            ("192.168.0.0", "192.168.255.255", Internal),
            ("100.64.0.0", "100.127.255.255", Internal),
            ("192.0.0.0", "192.0.0.255", Internal),
            ("192.0.2.0", "192.0.2.255", Internal),
            ("198.18.0.0", "198.19.255.255", Internal),
            ("198.51.100.0", "198.51.100.255", Internal),
            ("203.0.113.0", "203.0.113.255", Internal),
            ("240.0.0.0", "255.255.255.254", Internal),
            ("::", "::", Forbidden),
            ("::1", "::1", Forbidden),
            (
                "fe80::",
                "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Forbidden,
            ),
            (
                "ff00::",
                "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Forbidden,
            ),
            ("2001::", "2001:0:ffff:ffff:ffff:ffff:ffff:ffff", Forbidden),
            (
                "fc00::",
                "fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Internal,
            ),
            (
                "fec0::",
                "feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
                Internal,
            ),
            (
                "2001:db8::",
                "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff",
                Internal,
            ),
            ("100::", "100::ffff:ffff:ffff:ffff", Internal),
            ("8.8.8.8", "8.8.8.8", Public),
            ("2606:4700::1111", "2606:4700::1111", Public),
        ];
        for (first, last, class) in rows {
            assert_eq!(classify(ip(first)), *class, "primo {first}");
            assert_eq!(classify(ip(last)), *class, "ultimo {last}");
        }
        // Appena fuori dai bordi.
        assert_eq!(classify(ip("9.255.255.255")), Public);
        assert_eq!(classify(ip("11.0.0.0")), Public);
        assert_eq!(classify(ip("172.15.255.255")), Public);
        assert_eq!(classify(ip("172.32.0.0")), Public);
        assert_eq!(classify(ip("100.63.255.255")), Public);
        assert_eq!(classify(ip("100.128.0.0")), Public);
        assert_eq!(classify(ip("198.17.255.255")), Public);
        assert_eq!(classify(ip("198.20.0.0")), Public);
        assert_eq!(classify(ip("2001:db9::")), Public);
        assert_eq!(classify(ip("100:0:0:1::")), Public);
    }

    #[test]
    fn mapped_addresses_take_ipv4_class() {
        use AddressClass::{Forbidden, Internal, Public};
        assert_eq!(classify(ip("::ffff:127.0.0.1")), Forbidden);
        assert_eq!(classify(ip("::ffff:10.0.0.1")), Internal);
        assert_eq!(classify(ip("::ffff:8.8.8.8")), Public);
        assert_eq!(classify(ip("::ffff:169.254.169.254")), Forbidden);
        assert_eq!(classify(ip("64:ff9b::808:808")), Public);
        assert_eq!(classify(ip("64:ff9b::7f00:1")), Forbidden);
        assert_eq!(classify(ip("64:ff9b::a00:1")), Internal);
        assert_eq!(classify(ip("2002:7f00:1::")), Forbidden);
        assert_eq!(classify(ip("2002:a00:1::")), Internal);
        assert_eq!(classify(ip("2002:808:808::")), Public);
    }

    #[test]
    fn check_addresses_order() {
        let policy = DestinationPolicy::default();
        let open = [net("10.0.0.0/8", Some(&["acme"]))];
        let all = [net("192.168.0.0/16", None)];
        // Misto pubblico + loopback: mai.
        assert_eq!(
            check_addresses(
                &[ip("8.8.8.8"), ip("127.0.0.1")],
                true,
                "acme",
                &open,
                &policy
            ),
            Err(DestinationError::Blocked)
        );
        // Interno non aperto.
        assert_eq!(
            check_addresses(&[ip("10.1.2.3")], true, "acme", &[], &policy),
            Err(DestinationError::Blocked)
        );
        // Interno aperto per acme: anche in chiaro; per beta no.
        assert_eq!(
            check_addresses(&[ip("10.1.2.3")], false, "acme", &open, &policy),
            Ok(())
        );
        assert_eq!(
            check_addresses(&[ip("10.1.2.3")], false, "beta", &open, &policy),
            Err(DestinationError::Blocked)
        );
        // Rete senza elenco di tenant: aperta a tutti.
        assert_eq!(
            check_addresses(&[ip("192.168.1.9")], false, "beta", &all, &policy),
            Ok(())
        );
        // Pubblico in chiaro: Insecure; con HTTPS va.
        assert_eq!(
            check_addresses(&[ip("8.8.8.8")], false, "acme", &open, &policy),
            Err(DestinationError::Insecure)
        );
        assert_eq!(
            check_addresses(&[ip("8.8.8.8")], true, "acme", &open, &policy),
            Ok(())
        );
        // Misto pubblico + interno aperto: in chiaro non basta.
        assert_eq!(
            check_addresses(
                &[ip("10.0.0.1"), ip("8.8.8.8")],
                false,
                "acme",
                &open,
                &policy
            ),
            Err(DestinationError::Insecure)
        );
        // Un forbidden vince su ogni rete aperta e su Insecure.
        let everything = [net("0.0.0.0/0", None)];
        assert_eq!(
            check_addresses(&[ip("127.0.0.1")], false, "acme", &everything, &policy),
            Err(DestinationError::Blocked)
        );
        assert_eq!(
            check_addresses(&[ip("169.254.169.254")], true, "acme", &everything, &policy),
            Err(DestinationError::Blocked)
        );
        // Nessun indirizzo: nessuna connessione.
        assert_eq!(
            check_addresses(&[], true, "acme", &open, &policy),
            Err(DestinationError::Blocked)
        );
        // Un interno mappato segue le reti aperte dell'IPv4 contenuto.
        assert_eq!(
            check_addresses(&[ip("::ffff:10.1.2.3")], true, "acme", &open, &policy),
            Ok(())
        );
        assert!(admitted(ip("8.8.8.8"), "acme", &[], &policy));
        assert!(!admitted(ip("10.0.0.1"), "acme", &[], &policy));
        assert!(!admitted(ip("127.0.0.1"), "acme", &everything, &policy));
    }

    /// La politica dei test fa contare il loopback come rete interna aperta
    /// per ogni tenant (anche per `http://`); gli altri `forbidden` restano
    /// chiusi.
    #[test]
    fn test_policy_admits_loopback_only() {
        let policy = DestinationPolicy {
            allow_loopback: true,
            ..DestinationPolicy::default()
        };
        assert!(admitted(ip("127.0.0.1"), "acme", &[], &policy));
        assert!(admitted(ip("::1"), "beta", &[], &policy));
        assert!(admitted(ip("::ffff:127.0.0.1"), "beta", &[], &policy));
        assert_eq!(
            check_addresses(&[ip("127.0.0.1")], false, "acme", &[], &policy),
            Ok(())
        );
        assert!(!admitted(ip("169.254.169.254"), "acme", &[], &policy));
        assert!(!admitted(ip("0.0.0.0"), "acme", &[], &policy));
        assert!(!admitted(ip("10.0.0.1"), "acme", &[], &policy));
        // Il loopback non apre per sbaglio i pubblici in chiaro.
        assert_eq!(
            check_addresses(&[ip("8.8.8.8")], false, "acme", &[], &policy),
            Err(DestinationError::Insecure)
        );
    }

    #[test]
    fn origin_drops_path_and_query() {
        let url = reqwest::Url::parse("https://u:p@crm.example.com:8443/a/b?k=x#f").unwrap();
        assert_eq!(origin(&url), "https://crm.example.com:8443");
        let url = reqwest::Url::parse("http://crm.example.com/a?k=x").unwrap();
        assert_eq!(origin(&url), "http://crm.example.com");
        let url = reqwest::Url::parse("https://[2606:4700::1111]:444/x").unwrap();
        assert_eq!(origin(&url), "https://[2606:4700::1111]:444");
    }

    #[test]
    fn open_network_round_trips_through_serde() {
        let original = net("10.0.0.0/8", Some(&["acme", "beta"]));
        let bson = mongodb::bson::to_bson(&original).unwrap();
        let back: OpenNetwork = mongodb::bson::from_bson(bson).unwrap();
        assert_eq!(back, original);
    }
}
