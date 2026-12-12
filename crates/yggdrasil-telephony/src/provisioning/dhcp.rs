//! Guida DHCP (Fase 3, pezzo 5): i valori da mettere nelle opzioni 66, 160 e
//! 43 del server DHCP per ogni produttore (spec §11). Funzione pura, usata da
//! REST, web e TUI.

use super::Vendor;
use serde::Serialize;

/// Dove i telefoni trovano il TFTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TftpTarget {
    pub host: String,
    pub port: u16,
    /// Percorso del token, `<token>/`.
    pub token_path: String,
}

/// Una riga della guida: opzione, produttori, valore e nota.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DhcpHint {
    pub option: u8,
    pub vendors: Vec<Vendor>,
    pub value: String,
    pub note: String,
    /// Il valore è un'assunzione non confermata dalla documentazione del
    /// produttore.
    pub assumption: bool,
}

/// Una riga della guida; `assumption` segna ciò che la documentazione del
/// produttore non conferma.
fn hint(
    option: u8,
    vendors: &[Vendor],
    value: impl Into<String>,
    note: &str,
    assumption: bool,
) -> DhcpHint {
    DhcpHint {
        option,
        vendors: vendors.to_vec(),
        value: value.into(),
        note: note.to_string(),
        assumption,
    }
}

const TOKEN_NOTE: &str = "Il token nell'opzione è visibile a tutta la LAN. I valori da verificare vanno confermati sul telefono.";

/// Le righe della guida per l'URL HTTPS del provisioning e, se acceso, per
/// il TFTP (spec §11). L'opzione 43 è solo un esempio della forma TLV: non
/// si costruisce per nessun produttore.
pub fn dhcp_guide(https_url: &str, tftp: Option<&TftpTarget>) -> Vec<DhcpHint> {
    let mut guide = vec![
        hint(
            66,
            &[Vendor::Snom],
            https_url,
            &format!(
                "URL HTTPS del tenant. Per Snom una 66 dentro la 43 vince sulla 66 diretta. {TOKEN_NOTE}"
            ),
            false,
        ),
        hint(
            66,
            &[Vendor::Yealink, Vendor::Poly, Vendor::Fanvil],
            https_url,
            &format!("URL HTTPS del tenant (da confermare sul telefono). {TOKEN_NOTE}"),
            true,
        ),
    ];
    if let Some(tftp) = tftp {
        guide.push(hint(
            66,
            &[Vendor::Yealink, Vendor::Snom, Vendor::Poly, Vendor::Fanvil],
            format!("tftp://{}:{}/{}", tftp.host, tftp.port, tftp.token_path),
            &format!(
                "URL TFTP del tenant, in alternativa all'HTTPS: porta e percorso col token da confermare sul telefono. {TOKEN_NOTE}"
            ),
            true,
        ));
        guide.push(hint(
            66,
            &[Vendor::Grandstream],
            format!("{}/{}", tftp.host, tftp.token_path.trim_end_matches('/')),
            &format!(
                "Host e percorso col token: senza schema il telefono usa il TFTP sulla porta 69, che l'host deve reindirizzare alla {}; il percorso porta il token perché il server vuole sempre <token>/<file>. Che il telefono accetti un percorso nella 66 è da confermare sul telefono. {TOKEN_NOTE}",
                tftp.port
            ),
            true,
        ));
    }
    guide.push(hint(
        160,
        &[Vendor::Poly],
        https_url,
        &format!("URL HTTPS del tenant. Per Poly la 160 vince sulla 66. {TOKEN_NOTE}"),
        false,
    ));
    guide.push(hint(
        160,
        &[Vendor::Grandstream],
        https_url,
        &format!("URL HTTPS del tenant, in alternativa alla 66 (da confermare sul telefono). {TOKEN_NOTE}"),
        true,
    ));
    guide.push(hint(
        43,
        &[],
        "codice (1 byte) lunghezza (1 byte) valore, per esempio 01 03 61 62 63",
        "Solo un esempio della forma TLV: la guida non costruisce la 43 per nessun produttore, il formato va verificato sul telefono.",
        true,
    ));
    guide
}
