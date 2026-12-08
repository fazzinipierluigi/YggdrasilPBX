//! Guida DHCP del TFTP (spec del pezzo 5, §11): valori per opzione e per
//! produttore, con `assumption` dove la documentazione non conferma.

use yggdrasil_telephony::provisioning::Vendor;
use yggdrasil_telephony::provisioning::dhcp::{DhcpHint, TftpTarget, dhcp_guide};

const HTTPS: &str = "https://pbx.example.com/_prov/tok123/";

fn target() -> TftpTarget {
    TftpTarget {
        host: "sip.example.com".to_string(),
        port: 6969,
        token_path: "tok123/".to_string(),
    }
}

fn find(guide: &[DhcpHint], option: u8, vendor: Vendor, tftp: bool) -> &DhcpHint {
    guide
        .iter()
        .find(|hint| {
            hint.option == option
                && hint.vendors.contains(&vendor)
                && hint.value.starts_with("tftp://") == tftp
        })
        .unwrap_or_else(|| panic!("riga {option} {vendor:?} tftp={tftp} assente"))
}

#[test]
fn dhcp_guide_values() {
    // Senza TFTP: solo l'URL HTTPS.
    let off = dhcp_guide(HTTPS, None);
    assert!(off.iter().all(|h| !h.value.starts_with("tftp://")));
    assert!(
        off.iter()
            .all(|h| h.option != 66 || !h.vendors.contains(&Vendor::Grandstream))
    );
    let snom = find(&off, 66, Vendor::Snom, false);
    assert_eq!(snom.value, HTTPS);
    assert!(!snom.assumption);
    for vendor in [Vendor::Yealink, Vendor::Poly, Vendor::Fanvil] {
        let hint = find(&off, 66, vendor, false);
        assert_eq!(hint.value, HTTPS);
        assert!(hint.assumption, "{vendor:?}");
    }
    let poly160 = find(&off, 160, Vendor::Poly, false);
    assert_eq!(poly160.value, HTTPS);
    assert!(!poly160.assumption);
    let gs160 = find(&off, 160, Vendor::Grandstream, false);
    assert_eq!(gs160.value, HTTPS);
    assert!(gs160.assumption);

    // Con il TFTP: righe in più.
    let tftp = target();
    let on = dhcp_guide(HTTPS, Some(&tftp));
    assert!(on.len() > off.len());
    for vendor in [Vendor::Yealink, Vendor::Snom, Vendor::Poly, Vendor::Fanvil] {
        let hint = find(&on, 66, vendor, true);
        assert_eq!(hint.value, "tftp://sip.example.com:6969/tok123/");
        assert!(hint.assumption, "{vendor:?}");
    }
    // Grandstream: host e percorso col token, senza schema né porta.
    let gs = on
        .iter()
        .find(|h| h.option == 66 && h.vendors.contains(&Vendor::Grandstream))
        .unwrap();
    assert_eq!(gs.value, "sip.example.com/tok123");
    assert!(gs.assumption);
    assert!(gs.note.contains("token"), "{}", gs.note);
    assert!(gs.note.contains("69"), "{}", gs.note);
    // Le righe HTTPS restano.
    assert_eq!(find(&on, 66, Vendor::Snom, false).value, HTTPS);
    // Note: precedenze, token visibile e valori da confermare.
    let notes: String = on
        .iter()
        .map(|h| h.note.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(notes.contains("43"), "{notes}");
    assert!(notes.contains("160"), "{notes}");
    assert!(notes.contains("LAN"), "{notes}");
    assert!(notes.contains("confermar"), "{notes}");
}

#[test]
fn option_43_is_only_an_example() {
    for guide in [dhcp_guide(HTTPS, None), dhcp_guide(HTTPS, Some(&target()))] {
        let rows: Vec<&DhcpHint> = guide.iter().filter(|h| h.option == 43).collect();
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert!(row.vendors.is_empty());
        assert!(row.assumption);
        // Nessun valore costruito dall'URL o dal TFTP.
        for forbidden in ["tok123", "example.com", "https", "tftp", "6969"] {
            assert!(!row.value.contains(forbidden), "{}", row.value);
        }
        assert!(
            row.value.to_lowercase().contains("lunghezza"),
            "{}",
            row.value
        );
        // Nessun'altra riga porta la 43 per un produttore.
        assert!(
            guide
                .iter()
                .filter(|h| h.option != 43)
                .all(|h| !h.value.is_empty())
        );
    }
}
