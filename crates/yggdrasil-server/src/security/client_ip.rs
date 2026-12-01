//! IP del client: il peer TCP, oppure, se il peer è un proxy fidato,
//! l'ultimo IP non fidato di `X-Forwarded-For`.

use std::net::IpAddr;
use yggdrasil_telephony::security::{Cidr, canonical_ip};

/// `true` se `ip` (anche IPv4 dentro IPv6) cade in una delle reti fidate.
pub fn is_trusted_proxy(ip: IpAddr, trusted: &[Cidr]) -> bool {
    let ip = canonical_ip(ip);
    trusted.iter().any(|network| network.contains(ip))
}

/// IP del client, oppure `None` se non si può stabilire (il chiamante non
/// imposta `ClientAddr` e il firewall rifiuta: chiude per default).
///
/// `xff` sono le righe dell'header `X-Forwarded-For`, nell'ordine, come byte
/// (un valore non ASCII non fa perdere l'header).
///
/// Con un peer non fidato vale il peer: l'header lo può scrivere chiunque.
/// Con un peer fidato:
/// - senza `X-Forwarded-For` il client è il peer;
/// - altrimenti si uniscono le righe e si legge da destra a sinistra
///   saltando i proxy fidati: il primo IP non fidato è il client;
/// - se la voce da usare non è un IP leggibile (vuota, `unknown`,
///   `[2001:db8::1]:443`, byte non validi) il client è sconosciuto: `None`;
/// - se tutte le voci sono proxy fidati il client è il peer.
///
/// Il risultato è sempre canonico ([`canonical_ip`]).
pub fn client_ip(peer: IpAddr, xff: &[&[u8]], trusted: &[Cidr]) -> Option<IpAddr> {
    let peer = canonical_ip(peer);
    if !is_trusted_proxy(peer, trusted) || xff.is_empty() {
        return Some(peer);
    }
    let entries = xff
        .iter()
        .flat_map(|line| line.split(|byte| *byte == b','))
        .collect::<Vec<_>>();
    for entry in entries.into_iter().rev() {
        let ip = canonical_ip(parse_entry(entry)?);
        if !is_trusted_proxy(ip, trusted) {
            return Some(ip);
        }
    }
    Some(peer)
}

fn parse_entry(entry: &[u8]) -> Option<IpAddr> {
    std::str::from_utf8(entry).ok()?.trim().parse().ok()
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

    fn resolve(peer: &str, lines: &[&str]) -> Option<IpAddr> {
        let lines: Vec<&[u8]> = lines.iter().map(|l| l.as_bytes()).collect();
        client_ip(ip(peer), &lines, &trusted())
    }

    #[test]
    fn untrusted_peer_ignores_the_header() {
        assert_eq!(
            resolve("198.51.100.9", &["203.0.113.7"]),
            Some(ip("198.51.100.9"))
        );
        assert_eq!(
            resolve("198.51.100.9", &["unknown"]),
            Some(ip("198.51.100.9"))
        );
    }

    #[test]
    fn trusted_peer_without_header_is_the_peer() {
        assert_eq!(resolve("127.0.0.1", &[]), Some(ip("127.0.0.1")));
    }

    #[test]
    fn header_is_walked_right_to_left_skipping_trusted_proxies() {
        assert_eq!(
            resolve("127.0.0.1", &["1.1.1.1, 203.0.113.7, 10.0.0.2"]),
            Some(ip("203.0.113.7"))
        );
    }

    #[test]
    fn two_header_lines_are_joined_in_order() {
        // Il proxy ha accodato una seconda riga: vale l'ultima, non la prima.
        assert_eq!(
            resolve("127.0.0.1", &["1.1.1.1", "203.0.113.7"]),
            Some(ip("203.0.113.7"))
        );
        assert_eq!(
            resolve("127.0.0.1", &["1.1.1.1, 203.0.113.7", "10.0.0.2"]),
            Some(ip("203.0.113.7"))
        );
    }

    #[test]
    fn all_trusted_chain_is_the_peer() {
        assert_eq!(
            resolve("127.0.0.1", &["10.0.0.5, 10.0.0.2"]),
            Some(ip("127.0.0.1"))
        );
    }

    #[test]
    fn an_unreadable_entry_makes_the_client_unknown() {
        for header in [
            "",
            " ",
            ",,",
            "unknown",
            "[2001:db8::1]:443",
            "203.0.113.7:8080",
            "203.0.113.7, unknown",
            "203.0.113.7,",
            "unknown, 10.0.0.2",
        ] {
            assert_eq!(resolve("127.0.0.1", &[header]), None, "header {header:?}");
        }
    }

    #[test]
    fn an_unreadable_entry_left_of_the_client_is_never_reached() {
        assert_eq!(
            resolve("127.0.0.1", &["unknown, 203.0.113.7"]),
            Some(ip("203.0.113.7"))
        );
    }

    #[test]
    fn non_ascii_bytes_are_not_ignored() {
        let bad: &[u8] = b"\xff";
        assert_eq!(client_ip(ip("127.0.0.1"), &[bad], &trusted()), None);
        let line: &[u8] = b"\xff\xfe, 203.0.113.7";
        assert_eq!(
            client_ip(ip("127.0.0.1"), &[line], &trusted()),
            Some(ip("203.0.113.7"))
        );
        let line: &[u8] = b"203.0.113.7, \xff";
        assert_eq!(client_ip(ip("127.0.0.1"), &[line], &trusted()), None);
    }

    #[test]
    fn ipv6_client_is_returned_as_is() {
        assert_eq!(resolve("::1", &["2001:db8::1"]), Some(ip("2001:db8::1")));
    }

    #[test]
    fn mapped_v6_peer_is_canonicalized() {
        assert_eq!(
            resolve("::ffff:198.51.100.9", &[]),
            Some(ip("198.51.100.9"))
        );
        assert_eq!(
            resolve("::ffff:127.0.0.1", &["::ffff:203.0.113.7"]),
            Some(ip("203.0.113.7"))
        );
    }
}
