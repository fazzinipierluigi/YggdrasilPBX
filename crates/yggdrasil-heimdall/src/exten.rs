//! Nome degli exten `g…` del dialplan di un attuatore (Ruling P2): uno per
//! destinazione distinta. Dialplan (telephony) e `continue` (server)
//! calcolano lo stesso nome con questa funzione.

use sha2::{Digest, Sha256};
use yggdrasil_wire::destination::Destination;

/// `g` più i primi 12 esadecimali dello SHA-256 del JSON della destinazione
/// (ordine dei campi della struttura, campi assenti omessi). Il JSON è già
/// fissato dal test `destination_json_unchanged` di `yggdrasil-wire`.
pub fn goto_exten(destination: &Destination) -> String {
    // La serializzazione di una struttura con soli testi e numeri non
    // fallisce; in caso contrario il nome resta comunque definito dal
    // testo vuoto.
    let json = serde_json::to_string(destination).unwrap_or_default();
    let digest = Sha256::digest(json.as_bytes());
    let mut name = String::with_capacity(13);
    name.push('g');
    for byte in digest.iter().take(6) {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_wire::destination::{DestinationKind, Greeting};

    /// Valori calcolati a mano con `sha256sum` sul JSON scritto qui.
    #[test]
    fn goto_exten_is_stable() {
        // {"kind":"extension","number":"201"}
        let plain = Destination::new(DestinationKind::Extension, "201");
        assert_eq!(goto_exten(&plain), "g3d3637396480");
        // {"kind":"actuator","number":"600"}
        let actuator = Destination::new(DestinationKind::Actuator, "600");
        assert_eq!(goto_exten(&actuator), "g0535f3ecc340");
        // {"kind":"queue","number":"sales"} contro la stessa con priorità 5
        let queue = Destination::new(DestinationKind::Queue, "sales");
        assert_eq!(goto_exten(&queue), "g0542f49bd175");
        let mut prioritized = queue.clone();
        prioritized.priority = Some(5);
        assert_eq!(goto_exten(&prioritized), "g74b6e8c62b2b");
        // {"kind":"voicemail","number":"101"} contro lo stesso con saluto
        let voicemail = Destination::new(DestinationKind::Voicemail, "101");
        assert_eq!(goto_exten(&voicemail), "g988971f35040");
        let mut busy = voicemail.clone();
        busy.greeting = Some(Greeting::Busy);
        assert_eq!(goto_exten(&busy), "gc538c854dec6");
    }

    /// Valore calcolato a mano con `sha256sum` sul JSON scritto qui: il
    /// nome di un instradamento entra nel `number` come gli altri tipi.
    #[test]
    fn goto_exten_of_dynamic_route_is_stable() {
        // {"kind":"dynamic_route","number":"cattivi_pagatori"}
        let route = Destination::new(DestinationKind::DynamicRoute, "cattivi_pagatori");
        assert_eq!(goto_exten(&route), "ga4314c7df45a");
    }

    #[test]
    fn exten_names_have_the_expected_shape() {
        let name = goto_exten(&Destination::new(DestinationKind::Hangup, ""));
        assert_eq!(name.len(), 13);
        assert!(name.starts_with('g'));
        assert!(name[1..].chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(
            name,
            goto_exten(&Destination::new(DestinationKind::Hangup, ""))
        );
    }
}
