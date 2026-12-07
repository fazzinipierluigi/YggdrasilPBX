//! Guida DHCP (Fase 3, pezzo 5): i valori da mettere nelle opzioni 66, 160 e
//! 43 del server DHCP per ogni produttore. Qui solo i tipi e il segnaposto:
//! la guida la scrive il Task 4.

use super::Vendor;

/// Dove i telefoni trovano il TFTP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TftpTarget {
    pub host: String,
    pub port: u16,
    /// Percorso del token, `<token>/`.
    pub token_path: String,
}

/// Una riga della guida: opzione, produttori, valore e nota.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhcpHint {
    pub option: u8,
    pub vendors: Vec<Vendor>,
    pub value: String,
    pub note: String,
    /// Il valore è un'assunzione non confermata dalla documentazione del
    /// produttore.
    pub assumption: bool,
}

/// Le righe della guida per l'URL HTTPS del provisioning e, se acceso, per
/// il TFTP. Segnaposto: vuota.
pub fn dhcp_guide(_https_url: &str, _tftp: Option<&TftpTarget>) -> Vec<DhcpHint> {
    Vec::new()
}
