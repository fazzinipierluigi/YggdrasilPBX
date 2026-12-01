//! IP del client: il peer TCP, oppure, se il peer è un proxy fidato,
//! l'ultimo IP non fidato di `X-Forwarded-For`.

use std::net::IpAddr;
use yggdrasil_telephony::security::{Cidr, canonical_ip};

/// `true` se `ip` (anche IPv4 dentro IPv6) cade in una delle reti fidate.
pub fn is_trusted_proxy(ip: IpAddr, trusted: &[Cidr]) -> bool {
    let ip = canonical_ip(ip);
    trusted.iter().any(|network| network.contains(ip))
}

/// IP del client.
///
/// Con un peer non fidato vale il peer: `X-Forwarded-For` lo può scrivere
/// chiunque. Con un peer fidato si legge l'header da destra a sinistra
/// saltando i proxy fidati: il primo IP non fidato è il client. Le voci che
/// non sono un IP (spazi, voci vuote, `unknown`, `[2001:db8::1]:443`) si
/// saltano; se non resta nessun IP non fidato vale il peer. Il risultato è
/// sempre canonico ([`canonical_ip`]).
pub fn client_ip(peer: IpAddr, xff: Option<&str>, trusted: &[Cidr]) -> IpAddr {
    let peer = canonical_ip(peer);
    if !is_trusted_proxy(peer, trusted) {
        return peer;
    }
    let Some(xff) = xff else {
        return peer;
    };
    xff.rsplit(',')
        .filter_map(|entry| entry.trim().parse::<IpAddr>().ok())
        .map(canonical_ip)
        .find(|ip| !is_trusted_proxy(*ip, trusted))
        .unwrap_or(peer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn trusted() -> Vec<Cidr> {
        vec![
            Cidr::parse("127.0.0.1/32").unwrap(),
            Cidr::parse("::1/128").unwrap(),
            Cidr::parse("10.0.0.0/8").unwrap(),
        ]
    }

    #[test]
    fn untrusted_peer_ignores_the_header() {
        let got = client_ip(ip("198.51.100.9"), Some("203.0.113.7"), &trusted());
        assert_eq!(got, ip("198.51.100.9"));
    }

    #[test]
    fn trusted_peer_without_header_is_the_peer() {
        assert_eq!(
            client_ip(ip("127.0.0.1"), None, &trusted()),
            ip("127.0.0.1")
        );
    }

    #[test]
    fn header_is_walked_right_to_left_skipping_trusted_proxies() {
        // Il client scrive 1.1.1.1 (falso); il proxy fidato 10.0.0.2 ha
        // aggiunto il vero IP, 203.0.113.7, e poi il proprio.
        let got = client_ip(
            ip("127.0.0.1"),
            Some("1.1.1.1, 203.0.113.7, 10.0.0.2"),
            &trusted(),
        );
        assert_eq!(got, ip("203.0.113.7"));
    }

    #[test]
    fn all_trusted_chain_falls_back_to_the_peer() {
        let got = client_ip(ip("127.0.0.1"), Some("10.0.0.5, 10.0.0.2"), &trusted());
        assert_eq!(got, ip("127.0.0.1"));
    }

    #[test]
    fn garbage_entries_are_skipped_and_never_panic() {
        for header in [
            "",
            " ",
            ",,,",
            "unknown",
            "[2001:db8::1]:443",
            "203.0.113.7:8080",
            "not an ip, , unknown",
            "\u{0}\u{1}",
        ] {
            assert_eq!(
                client_ip(ip("127.0.0.1"), Some(header), &trusted()),
                ip("127.0.0.1"),
                "header {header:?}"
            );
        }
    }

    #[test]
    fn garbage_next_to_a_valid_entry_is_skipped() {
        let got = client_ip(
            ip("127.0.0.1"),
            Some("203.0.113.7, unknown, , 10.0.0.2"),
            &trusted(),
        );
        assert_eq!(got, ip("203.0.113.7"));
    }

    #[test]
    fn ipv6_client_is_returned_as_is() {
        let got = client_ip(ip("::1"), Some("2001:db8::1"), &trusted());
        assert_eq!(got, ip("2001:db8::1"));
    }

    #[test]
    fn mapped_v6_peer_is_canonicalized() {
        // Socket dual-stack: il peer arriva come ::ffff:a.b.c.d.
        assert_eq!(
            client_ip(ip("::ffff:198.51.100.9"), None, &trusted()),
            ip("198.51.100.9")
        );
        // Un peer fidato scritto così resta fidato, e la voce mappata
        // dell'header diventa IPv4.
        assert_eq!(
            client_ip(
                ip("::ffff:127.0.0.1"),
                Some("::ffff:203.0.113.7"),
                &trusted()
            ),
            ip("203.0.113.7")
        );
    }
}
